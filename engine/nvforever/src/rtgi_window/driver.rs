//! The window's main world [design] (#3009 exterior S4, rtgi-volume.md "The exterior window:
//! driver"): the visit (an exterior's, `rtgi_volume::exterior_place`), its request (the empty texture
//! under the visit's screen, as the made window's aid asks for it, then the window's textures), the
//! scene (taken in a frame, made on a worker, again when the camera moves [`MOVE_SCENE`] or its
//! translucent source membership or geometry changes), the window (re-centred by schedule.rs `recentre`) and its points (made on a
//! worker), handed to the render world (render.rs) which solves them into the bound texture.
//!
//! Every write of the request is a command that looks at the resource as it is applied, under one
//! rule ([`writes`]): it goes in where there is none or where the one there is this visit's and
//! older; a request of another visit (the interior entry's) is never replaced or removed here, so
//! the two never hold one for the same view. What the driver keeps of the request it asked for
//! (its revision, its window, the points handed on with it) changes only in the command that wrote
//! it. A write refused, or this visit's request taken away, pauses the window for [`RETRY`] and it
//! starts again: exterior visits last long.

use super::collect::{self, Taken, WindowLimits, MARGIN};
use super::jobs::{self, ms, PointsDone, SceneDone, SceneJob, SceneLight};
use super::link::{Install, LampLight, Link, SkyLight};
use super::schedule::{self, Place as Point};
use super::Aids;
use crate::rtgi_collect::assemble::{light_of, LampSeen};
use crate::rtgi_collect::capture::{Bounds, Capture, CaptureLimits};
use crate::rtgi_collect::land;
use crate::rtgi_collect::worker::{Polled, Worker};
use crate::rtgi_collect::Disk;
use crate::rtgi_volume::{exterior_place, shared_budget, sky_strength, sky_view, sun_gain, Place, RtgiRequest};
use crate::world::{Streamer, WorldData};
use bevy::prelude::*;
use nvf_assets::GameData;
use nvf_rtgi::{Counts, LightState, PreparedScene, SolvedVolume, SLABS};
use nvf_rtgi_live::{Budget, Tables};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[path = "source_watch.rs"]
mod source_watch;
use source_watch::{RebuildBudget, Refresh, SourceWatch};

/// [design] The camera this far from the last scene's centre: another scene is taken.
pub(super) const MOVE_SCENE: f32 = 2048.0;
/// The empty texture's revision (as the made window's), and the first of a solved one (past the
/// entry's revisions, so that nothing of the entry's ever takes one of the window's for its own).
pub(super) const EMPTY_REVISION: u64 = 1;
pub(super) const FIRST: u64 = 4;
const _: () = assert!(FIRST > crate::rtgi_volume::entry::visit::GAVE_UP, "past the entry's revisions");
/// [design] After a refused scene, a refused write of the request or the request taken away,
/// seconds before the window tries again.
const RETRY: Duration = Duration::from_secs(10);
/// [design] Seconds between two lines of the same refusal.
const SAY_AGAIN: Duration = Duration::from_secs(10);
/// The fixture query is more expensive than the per-frame sky read.
const LAMP_SCAN: Duration = Duration::from_millis(500);
/// Limit the entities visited by a periodic scan as well as the fixtures it keeps.
const LAMP_CANDIDATES: usize = 16_384;
/// Perceptual thresholds for fixture display colour drift before repacking the lamp grid.
const LAMP_DISPLAY_ABS_STEP: f32 = 0.01;
const LAMP_DISPLAY_REL_STEP: f32 = 0.02;

fn lamp_component_equivalent(a: f32, b: f32) -> bool {
    if !a.is_finite() || !b.is_finite() {
        return a.to_bits() == b.to_bits();
    }
    if (a > 0.0) != (b > 0.0) {
        return false;
    }
    (a - b).abs() <= LAMP_DISPLAY_ABS_STEP.max(LAMP_DISPLAY_REL_STEP * a.abs().max(b.abs()))
}

fn lamps_equivalent(a: &[LampSeen], b: &[LampSeen]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            let LampSeen { position, display, range, cone } = x;
            *position == y.position
                && *range == y.range
                && *cone == y.cone
                && display.iter().zip(y.display).all(|(&c, d)| lamp_component_equivalent(c, d))
        })
}

/// Main world: the visit and its window.
#[derive(Resource)]
pub(super) struct Driver {
    link: Link,
    aids: Aids,
    limits: WindowLimits,
    budget: Budget,
    place: Option<Place>,
    /// This visit's window ended (the render world gave it the stock light, plan.rs, or the
    /// window's kernel was not made): nothing more is done in it.
    stopped: bool,
    /// Nothing is asked for or taken before this (a write of the request refused, or the request
    /// taken away): then the window starts again.
    paused: Option<Instant>,
    scenes: Worker<(u64, Vec3, f64, Result<SceneDone, String>)>,
    /// Sampled in the same Last frame as the scene currently being built.
    pending_watch: Option<SourceWatch>,
    source_budget: RebuildBudget,
    emission: Worker<Result<(u64, nvf_rtgi_live::WindowEmission), String>>,
    emission_dirty: bool,
    emission_retry: Option<Instant>,
    points: Worker<PointsDone>,
    lamps: Worker<Result<LampLight, String>>,
    /// The scenes taken in the run; the current one on the CPU, for the points of later windows.
    gen: u64,
    scene: Option<SceneCpu>,
    /// The window wanted, and the points of a window not handed on yet (a refused texture).
    want: Option<Point>,
    pending: Option<PointsDone>,
    /// What the render world was last handed: the scene and the window.
    handed: Option<(u64, Point)>,
    /// The last texture written as the request: its revision and window (both 0 / none while none
    /// is); and the last revision asked for, written or not (each write asks for a newer one).
    revision: u64,
    published: Option<Point>,
    asked: u64,
    /// No scene taken before this.
    not_before: Option<Instant>,
    said: HashMap<&'static str, Instant>,
    /// The exterior's light last handed to the render world, and the count of those handed on.
    sky: Option<SkyLight>,
    skies: u64,
}

struct SceneCpu {
    gen: u64,
    centre: Vec3,
    /// In its own frame, from this place (`collect::build`, `jobs::window_points`).
    scene: Arc<PreparedScene>,
    origin: Point,
    tables: Arc<Tables>,
    gathered: Bounds,
    lamps: LampScan,
    sources: Option<SourceWatch>,
}

/// The last canonical fixture sample and at most one newer grid waiting to be packed.
struct LampScan {
    rows: Vec<LampSeen>,
    next: Instant,
    revision: u64,
    packing: Option<u64>,
    pending: Option<Arc<LightState>>,
    retry_at: Option<Instant>,
}

impl LampScan {
    fn new(rows: Vec<LampSeen>) -> Self {
        LampScan { rows, next: Instant::now(), revision: 0, packing: None, pending: None, retry_at: None }
    }

    fn changed(&mut self, rows: Vec<LampSeen>, mut light: LightState, origin: Vec3) -> bool {
        if lamps_equivalent(&self.rows, &rows) {
            return false;
        }
        self.rows = rows;
        self.revision += 1;
        collect::local_lamps(&mut light, origin);
        self.pending = Some(Arc::new(light));
        self.retry_at = None;
        true
    }

    fn ready(&self, now: Instant) -> Option<Arc<LightState>> {
        self.pending.as_ref().filter(|_| self.retry_at.is_none_or(|at| now >= at)).cloned()
    }

    fn refused(&mut self, now: Instant) {
        self.retry_at = Some(now + RETRY);
    }

    fn finished(&mut self, now: Instant, accepted: bool) {
        if self.packing.take() == Some(self.revision) {
            if accepted {
                (self.pending, self.retry_at) = (None, None);
            } else {
                self.refused(now);
            }
        }
    }
}

impl Driver {
    pub(super) fn new(link: Link, aids: Aids) -> Driver {
        Driver {
            link,
            aids,
            limits: WindowLimits::default(),
            budget: shared_budget(),
            place: None,
            stopped: false,
            paused: None,
            scenes: Worker::default(),
            pending_watch: None,
            source_budget: RebuildBudget::default(),
            emission: Worker::default(),
            emission_dirty: false,
            emission_retry: None,
            points: Worker::default(),
            lamps: Worker::default(),
            gen: 0,
            scene: None,
            want: None,
            pending: None,
            handed: None,
            revision: 0,
            published: None,
            asked: 0,
            not_before: None,
            said: HashMap::new(),
            sky: None,
            skies: 0,
        }
    }

    /// A line at most every [`SAY_AGAIN`] for each `key`.
    fn say(&mut self, key: &'static str, line: String) {
        if self.said.get(key).is_none_or(|t| t.elapsed() >= SAY_AGAIN) {
            info!("{line}");
            self.said.insert(key, Instant::now());
        }
    }

    /// The workers' jobs dropped (not only cancelled): a job let go asks its work to stop, and what
    /// the work gives after that is dropped on its own thread (nobody listens), a scene's room under
    /// the device's gate (link.rs `SceneRoom`), so that no finished result waits in a channel holding
    /// its structures, tables and their allowances on the run's one budget (the interior entry's
    /// reserves on it too) while this driver does nothing more (another visit, or one ended).
    fn let_go_work(&mut self) {
        (self.scenes, self.points, self.lamps) = (Worker::default(), Worker::default(), Worker::default());
        self.pending_watch = None;
        self.emission = Worker::default();
        self.emission_dirty = false;
        self.emission_retry = None;
    }

    /// Everything of the visit let go: its work cancelled, its scene and points dropped, the render
    /// world told (it lets its part go at its next frame), the request removed where it is this
    /// visit's.
    fn end(&mut self, commands: &mut Commands, why: &str) {
        let Some(place) = self.place else { return };
        if self.scene.is_some() || self.revision > 0 || self.scenes.busy() {
            info!("rtgi window: {:08X} visit {}: ended ({why}); its scene, points and texture let go", place.cell, place.travels);
        }
        self.let_go_work();
        let (scene, install) = {
            let mut s = self.link.lock();
            s.visit = None;
            s.retire_below = self.gen + 1;
            s.lamps = None;
            s.emission = None;
            s.sky = None;
            (s.scene.take(), s.install.take())
        };
        drop((scene, install));
        (self.scene, self.want, self.pending, self.handed, self.published, self.sky) = (None, None, None, None, None, None);
        self.revision = 0;
        commands.queue(move |world: &mut World| {
            if world.get_resource::<RtgiRequest>().is_some_and(|r| r.place() == place) {
                world.remove_resource::<RtgiRequest>();
            }
        });
    }
}

/// What the main world reads of a frame.
#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct Frame<'w, 's> {
    streamer: Option<Res<'w, Streamer>>,
    script: Option<Res<'w, nvf_play::script::ScriptState>>,
    world: Option<Res<'w, WorldData>>,
    data: Option<Res<'w, GameData>>,
    request: Option<Res<'w, RtgiRequest>>,
    camera: Query<'w, 's, &'static GlobalTransform, crate::fly::WorldCamera>,
}

/// Once a frame in `Last`, after the loading screen looked: the visit, its request, the workers'
/// results, the window, and the scene where one is due.
pub(super) fn drive(mut commands: Commands, mut driver: ResMut<Driver>, frame: Frame, capture: Capture) {
    let d = &mut *driver;
    let here = exterior_place(frame.streamer.as_deref(), frame.script.as_deref(), frame.world.as_deref());
    d.visit(&mut commands, here);
    let Some(here) = here else { return };
    let camera = frame.camera.single().ok().map(GlobalTransform::translation);
    let (capability, kernel_failed, ended, shared_gen, retire_below) = {
        let mut s = d.link.lock();
        s.eye = camera;
        (s.capability.clone(), s.kernel.as_ref().is_some_and(Result::is_err), s.ended, s.scene.as_ref().map(|scene| scene.gen), s.retire_below)
    };
    match capability {
        None => return,
        Some(Err(_)) => return,
        Some(Ok(())) => {}
    }
    if d.stopped {
        return;
    }
    // The window's kernel not made (render.rs): as the device refused, the stock light outdoors.
    if kernel_failed {
        d.end(&mut commands, "the window's kernel was not made");
        (d.place, d.stopped) = (Some(here), true);
        return;
    }
    if ended == Some(here) {
        d.end(&mut commands, "the render world gave the visit the stock light");
        (d.place, d.stopped) = (Some(here), true);
        return;
    }
    // A pause (a write refused, the request taken away): the workers looked at, nothing asked for.
    if d.pausing(Instant::now()) {
        // Points that come in are kept for after it, not handed on: no request is written in a
        // pause (#8341).
        poll(d, here, &mut commands);
        return;
    }
    // After a pause (the request taken away let the render world's visit go), the visit is the
    // render world's again (#8341).
    d.resume(here);
    // The request: the empty texture while none of this visit's is there (under the visit's screen
    // its readers are made then, plan.rs); one taken away after a solved one was written pauses the
    // window, which then starts again.
    match frame.request.as_deref().filter(|r| r.place() == here) {
        None if d.revision > 0 => return d.taken_away(&mut commands, here),
        None => commands.queue(move |world: &mut World| {
            let there = world.get_resource::<RtgiRequest>().map(|r| (r.place(), r.revision()));
            if writes(there, (here, EMPTY_REVISION)) {
                world.insert_resource(RtgiRequest::window_empty(here, EMPTY_REVISION));
            }
        }),
        Some(_) => {}
    }
    hand_sky(d, &capture);
    poll(d, here, &mut commands);
    if let Some(streamer) = frame.streamer.as_deref() {
        hand_lamps(d, here, &capture, streamer, shared_gen);
    }
    let Some(camera) = camera else { return };
    let shape = d.aids.shape;
    let want = d.update_want(camera);
    // Points of a refused texture tried again; else those of the wanted window in the current scene.
    if let Some(p) = d.pending.take() {
        publish(d, here, p, &mut commands);
    }
    if let Some(gen) = d.wants_points(retire_below, want) {
        let s = d.scene.as_ref().expect("there is one");
        let (scene, origin, tables, shape) = (s.scene.clone(), s.origin, s.tables.clone(), d.aids.shape);
        if let Err(why) = d.points.start(here, move |cancel| jobs::window_points(&scene, origin, &tables, &shape, gen, want, cancel)) {
            d.say("points thread", format!("rtgi window: the points not started: {why}"));
        }
    }
    let (Some(streamer), Some(world), Some(data)) = (frame.streamer.as_deref(), frame.world.as_deref(), frame.data.as_deref()) else { return };
    let now = Instant::now();
    if d.scenes.busy() || d.not_before.is_some_and(|at| now < at) {
        return;
    }
    let replace = needs_scene(d.scene.as_ref().map(|s| (s.gen, s.centre)), camera, retire_below);
    let mut changed = None;
    if let Some((watch, bounds)) = d.scene.as_mut().filter(|_| !replace).and_then(|s| Some((s.sources.as_mut()?, s.gathered))) {
        if watch.due(now) {
            match watch.poll(now, &capture, &collect::scope(streamer, bounds), &d.source_budget) {
                Ok(()) => {
                    changed = watch.decision(now, &d.source_budget);
                    if changed == Some(Refresh::Relight) {
                        watch.accept_light(now);
                        info!("rtgi window: scene {}: settled translucent source change; repacking source emission", d.gen);
                        d.emission_dirty = true;
                    }
                }
                Err(why) => d.say("source watch", format!("rtgi window: translucent source observation refused ({why})")),
            }
        }
        hand_emission(d, here, &capture, data, world, now);
    }
    if (!replace && changed != Some(Refresh::Rebuild)) || !cells_in(streamer, &shape.bounds_at(camera).grown(MARGIN)) {
        return;
    }
    let start = Instant::now();
    let gathered = shape.bounds_at(camera).grown(MARGIN);
    let watch = if d.aids.emission_gain > 0.0 {
        match capture.translucent_watch(&collect::scope(streamer, gathered), None, d.limits.capture.candidates) {
            Ok(rows) => {
                let previous = d.scene.as_ref().and_then(|s| s.sources.as_ref());
                let keep_absent = d.scene.as_ref().is_some_and(|s| s.gathered == gathered);
                Some(SourceWatch::new(rows, now, previous, keep_absent))
            }
            Err(why) => {
                d.say("source watch", format!("rtgi window: translucent source observation refused ({why})"));
                None
            }
        }
    } else { None };
    if changed == Some(Refresh::Rebuild) {
        d.source_budget.charge(now);
    }
    let taken = collect::take(camera, &shape, &capture, streamer, world, &d.limits, watch.is_none());
    match taken {
        Ok(mut taken) => {
            if changed == Some(Refresh::Rebuild) {
                info!("rtgi window: scene {}: settled translucent source change in membership or geometry; taking a new scene", d.gen);
            }
            if let Some(watch) = &watch {
                capture.window_sources(&watch.poses(), &mut taken.observed);
            }
            d.pending_watch = watch;
            start_scene(d, here, camera, want, taken, ms(start.elapsed()), Disk::new(data, world));
        }
        Err(why) => {
            let take_ms = ms(start.elapsed());
            d.not_before = Some(Instant::now() + RETRY);
            d.say("take", format!("rtgi window: {:08X} visit {}: the scene not taken ({why}), {take_ms:.2} ms on the main thread; again in {} s", here.cell, here.travels, RETRY.as_secs()));
        }
    }
}

/// Coalesce changes while a source-only pack runs. Retry a failed pack from the accepted
/// phases, and publish only to the scene whose local frame it used.
fn hand_emission(d: &mut Driver, here: Place, capture: &Capture, data: &GameData, world: &WorldData, now: Instant) {
    let result = match d.emission.poll(Some(here)) {
        Polled::Done(Ok(Ok((gen, rows)))) => {
            let mut shared = d.link.lock();
            if !d.emission_dirty && shared.visit == Some(here) && shared.retire_below <= gen && shared.scene.as_ref().is_some_and(|s| s.gen == gen) {
                shared.emission = Some((gen, Arc::new(rows)));
            }
            Ok(())
        }
        Polled::Done(Err(why) | Ok(Err(why))) => Err(why),
        _ => Ok(()),
    };
    let result = result.and_then(|()| {
        if !d.emission_dirty || d.emission.busy() || d.emission_retry.is_some_and(|at| now < at) { return Ok(()); }
        let Some(scene) = &d.scene else { return Ok(()) };
        let Some(watch) = &scene.sources else { return Ok(()) };
        let mut seen = Default::default();
        capture.window_sources(&watch.poses(), &mut seen);
        let origin = nvf_rtgi::V3(schedule::world_of(scene.origin, d.aids.shape.spacing).to_array());
        let (gen, disk) = (scene.gen, Disk::new(data, world));
        d.emission.start(here, move |cancel| jobs::emission(seen, disk, origin, cancel).map(|rows| (gen, rows)))?;
        d.emission_dirty = false;
        Ok(())
    });
    if let Err(why) = result {
        d.emission_dirty = true;
        d.emission_retry = Some(now + RETRY);
        d.say("source pack", format!("rtgi window: source pack refused ({why}); keeping the last light"));
    }
}

/// After the worker retires a room, the retained CPU scene cannot resume solving. Rebuild even if
/// the camera and clip have returned to their installed state. A just-installed scene may equal
/// the watermark or be newer than the snapshot of it at the start of this frame.
fn needs_scene(installed: Option<(u64, Vec3)>, camera: Vec3, retire_below: u64) -> bool {
    installed.is_none_or(|(gen, centre)| gen < retire_below || centre.distance(camera) > MOVE_SCENE)
}

#[cfg(test)]
#[test]
fn retries_a_retired_scene_after_a_stationary_change_reverts() {
    let camera = Vec3::ZERO;
    assert!(!needs_scene(Some((5, camera)), camera, 5));
    assert!(needs_scene(Some((5, camera)), camera, 6));
    assert!(!needs_scene(Some((6, camera)), camera, 5));
    assert!(!needs_scene(Some((6, camera)), camera, 6));
}

/// The developer aid of the openness of the window's bounce, 0..1 (rt_settings.rs `SUN_OPEN`).
pub(super) const SUN_OPEN_AID: &str = "NVF_PLAY_DEBUG_RTGI_SUN_OPEN";

/// The openness of the window's bounce (rtgi_volume.wesl `nvf_rtgi_sky_light`, the uniform's
/// `sky.w`) [design]: `NVF_PLAY_DEBUG_RTGI_SUN_OPEN` (0..1, clamped) where set; else, where the
/// look's aid `NVF_PLAY_DEBUG_RTGI_LOOK` is set, the look it asks for (pronounced, else the faithful
/// look, as rt_settings.rs `base_of` reads it); else the Bounce light look row's (rt_settings.rs
/// `SUN_OPEN`: Faithful 0, Softer 0.5, Pronounced 1). Read once for the run.
pub(super) fn sun_open() -> f32 {
    static OPEN: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *OPEN.get_or_init(|| open_of(crate::dev_aids::var(SUN_OPEN_AID), crate::dev_aids::var(crate::rt_settings::LOOK_AID), crate::rt_settings::choice().look))
}

/// [`sun_open`] of the aids' texts and the row's look.
pub(super) fn open_of(open_aid: Option<String>, look_aid: Option<String>, look: crate::rt_settings::Look) -> f32 {
    use crate::rt_settings::Look;
    let of_look = match look_aid {
        Some(v) if v == "pronounced" => Look::Pronounced.sun_open(),
        Some(_) => Look::Faithful.sun_open(),
        None => look.sun_open(),
    };
    let Some(text) = open_aid else { return of_look };
    text.trim().parse::<f32>().ok().filter(|o| o.is_finite()).map(|o| o.clamp(0.0, 1.0)).unwrap_or_else(|| {
        warn!("{SUN_OPEN_AID}={text:?} is no number; using {of_look}");
        of_look
    })
}

/// The one rule of every write of the request [design]: it goes in where there is none (`there`:
/// the place and revision of the one there is), or where the one there is of the same visit and
/// older than `new`; never over another visit's (the interior entry's), nor over a newer one of
/// this visit (the empty texture, revision 1, never over a solved one).
pub(super) fn writes(there: Option<(Place, u64)>, new: (Place, u64)) -> bool {
    there.is_none_or(|(place, revision)| place == new.0 && revision < new.1)
}

/// The exterior's ambient and directionals of this frame (`Lighting::sky`: a resource and the
/// directionals' few entities, read on the main thread) handed to the render world where they moved
/// past schedule.rs `SKY_STEP` since the last handed on: it lights the window's kernel with them
/// (render.rs), so that the bounce follows the sun and the weather without another scene [design].
fn hand_sky(d: &mut Driver, capture: &Capture) {
    let seen = match capture.lighting().sky(CaptureLimits::default().lamps) {
        Ok(seen) => seen,
        Err(why) => return d.say("sky", format!("rtgi window: the exterior's light not read ({why}); the kernel keeps the last")),
    };
    // In the order a scene's light has them (assemble.rs `light_of`).
    let directionals = light_of(seen.ambient, Vec::new(), seen.directionals).0.directionals;
    let ambient = nvf_rtgi::V3(seen.ambient);
    if d.sky.as_ref().is_some_and(|s| !schedule::sky_moved((s.ambient, &s.directionals), (ambient, &directionals))) {
        return;
    }
    d.skies += 1;
    let sky = SkyLight { number: d.skies, ambient, directionals };
    d.link.lock().sky = Some(sky.clone());
    d.sky = Some(sky);
}

/// Sample fixtures in the scene's original bounds, even if the camera and window have stopped.
/// A worker builds a grid only for changed rows, keeping at most one newer sample waiting.
fn hand_lamps(d: &mut Driver, here: Place, capture: &Capture, streamer: &Streamer, shared_gen: Option<u64>) {
    let Some(scene) = d.scene.as_mut().filter(|s| Some(s.gen) == shared_gen) else {
        // The scene worker retires the old GPU room before it builds the replacement.
        d.lamps.cancel();
        let _ = d.lamps.poll(Some(here));
        return;
    };
    let mut refused = None;
    let now = Instant::now();
    let scan = &mut scene.lamps;
    let gen = scene.gen;
    if now >= scan.next {
        scan.next = now + LAMP_SCAN;
        let scope = collect::scope(streamer, scene.gathered);
        match capture.lighting().seen_window(&scope, d.limits.capture.lamps, LAMP_CANDIDATES) {
            Ok(seen) => {
                // Keep the sky out of the job. The render world combines the result with the sky
                // of the frame it is applied in, even if it moved during packing.
                let (light, rows) = light_of([0.0; 3], seen.lamps.into_iter().map(|row| row.lamp).collect(), Vec::new());
                scan.changed(rows, light, schedule::world_of(scene.origin, d.aids.shape.spacing));
            }
            Err(why) => refused = Some(why),
        }
    }
    match d.lamps.poll(Some(here)) {
        Polled::Done(Ok(Ok(light))) if scan.packing.is_some_and(|revision| light.matches(gen, revision)) => {
            scan.finished(now, true);
            let mut shared = d.link.lock();
            if shared.visit == Some(here)
                && shared.retire_below <= gen
                && shared.scene.as_ref().is_some_and(|s| s.gen == gen)
                && shared.lamps.as_ref().is_none_or(|l| l.gen != gen || l.revision < light.revision)
            {
                shared.lamps = Some(Arc::new(light));
            }
        }
        Polled::Done(Ok(Err(why)) | Err(why)) => {
            scan.finished(now, false);
            refused = Some(why);
        }
        Polled::Done(Ok(Ok(_))) | Polled::Stale => scan.packing = None,
        _ => {}
    }
    if let Some(light) = (!d.lamps.busy()).then(|| scan.ready(now)).flatten() {
        let revision = scan.revision;
        match d.lamps.start(here, move |cancel| jobs::pack_lamps(gen, revision, &light, cancel)) {
            Ok(()) => scan.packing = Some(revision),
            Err(why) => {
                scan.refused(now);
                refused = Some(why);
            }
        }
    }
    if let Some(why) = refused {
        d.say("lamps", format!("rtgi window: scene {gen}: fixture lights not refreshed ({why}); the kernel keeps the last"));
    }
}

/// The once-a-scene line of its light: the sun bounced (where it is and its display value), the
/// ambient, the lamps.
fn light_line(here: Place, gen: u64, light: &SceneLight) {
    let a = light.ambient.0;
    let suns = if light.directionals.is_empty() {
        "no directional (nothing of a sun bounced)".to_string()
    } else {
        light.directionals.iter().map(|s| {
            let ([x, y, z], [r, g, b]) = (s.to_source.0, s.display.0);
            format!("the sun bounced with shadow rays, towards ({x:.3}, {y:.3}, {z:.3}) display ({r:.3}, {g:.3}, {b:.3})")
        }).collect::<Vec<_>>().join(", ")
    };
    info!(
        "rtgi window: {:08X} visit {}: scene {gen}'s light: {suns}; ambient ({:.3}, {:.3}, {:.3}); {} lamps of the window's cells; sun gain {:.2}, open {:.2}",
        here.cell,
        here.travels,
        a[0],
        a[1],
        a[2],
        light.lamps,
        sun_gain(),
        sun_open()
    );
}

/// Whether the loaded cells are in and drawn whole under `gathered`: the start's or the travel's
/// cells settled, none of the grid squares it meets spawning or fading in.
pub(super) fn cells_in(streamer: &Streamer, gathered: &crate::rtgi_collect::capture::Bounds) -> bool {
    let Ok(squares) = land::cells_meeting(gathered) else { return false };
    streamer.settled && squares.iter().all(|g| !streamer.spawning.contains_key(g) && streamer.fades.get(g).is_none_or(|f| f.leaving))
}

/// The scene's worker started on what was taken.
fn start_scene(d: &mut Driver, here: Place, camera: Vec3, want: Point, taken: Taken, take_ms: f64, disk: Disk) {
    d.gen += 1;
    let job = SceneJob {
        watch_sources: d.pending_watch.is_some(),
        visit: here,
        gen: d.gen,
        taken,
        disk,
        limits: d.limits,
        threads: std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, nvf_rtgi::MOST_THREADS)),
        rays: d.aids.rays,
        shape: d.aids.shape,
        low: want,
        // The scene's own frame [design]: the camera's place, a whole multiple of the spacing.
        origin: schedule::point_of(camera, d.aids.shape.spacing),
        link: d.link.clone(),
        budget: d.budget.clone(),
    };
    let gen = d.gen;
    if let Err(why) = d.scenes.start(here, move |cancel| (gen, camera, take_ms, jobs::scene(job, cancel))) {
        d.pending_watch = None;
        d.not_before = Some(Instant::now() + RETRY);
        d.say("scene thread", format!("rtgi window: the scene not started: {why}"));
    }
}

/// The workers' results: a scene (its line, its room for the render world, its points), points.
fn poll(d: &mut Driver, here: Place, commands: &mut Commands) {
    match d.scenes.poll(Some(here)) {
        Polled::Done(Ok((gen, centre, take_ms, Ok(done)))) => {
            let SceneDone { scene, origin, tables, gpu, summary, build_ms, tables_ms, waited_ms, upload_ms, structures_ms, charge, table_bytes, points, boxes, light, lamps } = done;
            let usage = d.budget.usage();
            info!(
                "rtgi window: {:08X} visit {}: scene {gen} around ({:.0}, {:.0}, {:.0}), shapes from ({:.0}, {:.0}, {:.0}) to ({:.0}, {:.0}, {:.0}) for the points' box from ({:.0}, {:.0}, {:.0}): {summary}; take {take_ms:.2} ms on the main thread, build {build_ms:.1} ms, tables {tables_ms:.1} ms ({} rays), last scene let go in {waited_ms:.1} ms, tables' upload {upload_ms:.1} ms, structures {structures_ms:.1} ms, points {:.1} ms; charged {} bytes of structures ({}), {table_bytes} of tables, {} of build scratch while built; {:.1} MiB held of {} MiB",
                here.cell,
                here.travels,
                centre.x,
                centre.y,
                centre.z,
                boxes[1].min.x,
                boxes[1].min.y,
                boxes[1].min.z,
                boxes[1].max.x,
                boxes[1].max.y,
                boxes[1].max.z,
                boxes[0].min.x,
                boxes[0].min.y,
                boxes[0].min.z,
                d.aids.rays,
                points.ms,
                charge.kept,
                charge.measure.word(),
                charge.scratch,
                usage.held as f64 / f64::from(1 << 20),
                d.budget.ceiling() >> 20,
            );
            light_line(here, gen, &light);
            // What was there (none: the worker took the last one) let go outside the lock.
            let last = d.link.lock().scene.replace(gpu);
            drop(last);
            d.lamps.cancel();
            d.emission.cancel();
            d.emission_dirty = false;
            d.emission_retry = None;
            d.scene = Some(SceneCpu { gen, centre, scene, origin, tables, gathered: boxes[1], lamps: LampScan::new(lamps), sources: d.pending_watch.take() });
            d.handed = None;
            hand_on(d, here, points, commands);
        }
        Polled::Done(Ok((gen, _, take_ms, Err(why)))) => {
            d.pending_watch = None;
            d.not_before = Some(Instant::now() + RETRY);
            d.say("scene", format!("rtgi window: {:08X} visit {}: scene {gen} refused, {why} (take {take_ms:.2} ms); again in {} s", here.cell, here.travels, RETRY.as_secs()));
        }
        Polled::Done(Err(panic)) => {
            d.pending_watch = None;
            d.not_before = Some(Instant::now() + RETRY);
            d.say("scene", format!("rtgi window: a panic in the scene's worker, {panic}"));
        }
        Polled::Stale | Polled::Idle | Polled::Busy => {}
    }
    match d.points.poll(Some(here)) {
        Polled::Done(Ok(points)) => hand_on(d, here, points, commands),
        Polled::Done(Err(panic)) => d.say("points", format!("rtgi window: a panic in the points' worker, {panic}")),
        Polled::Stale | Polled::Idle | Polled::Busy => {}
    }
}

/// Points that came in: handed on ([`publish`]), or kept for after a pause (the newest replacing
/// any kept), as nothing is written in one (#8341).
fn hand_on(d: &mut Driver, here: Place, p: PointsDone, commands: &mut Commands) {
    if d.paused.is_some() {
        d.pending = Some(p);
    } else {
        publish(d, here, p, commands);
    }
}

/// Points of a window handed to the render world, where they are of the current scene and of the
/// window wanted (else dropped: others are made): with the texture as it is where it is of their
/// window (another scene), else with a new one asked for (the next revision, cleared: the stock
/// light where nothing is copied over or solved yet). The new request is written by a command
/// under [`writes`]; only where it went in does the driver take it for its own (its revision and
/// window) and hand the points on; refused, the points wait and the window pauses for [`RETRY`].
fn publish(d: &mut Driver, here: Place, p: PointsDone, commands: &mut Commands) {
    let points = match p.points {
        Ok(points) => points,
        Err(why) => {
            d.handed = Some((p.gen, p.low));
            d.say("points", format!("rtgi window: {:08X} visit {}: the points of the window from {:?} refused, {why}", here.cell, here.travels, p.low));
            return;
        }
    };
    let scene = d.link.lock().scene.clone().filter(|s| s.gen == p.gen);
    let charge = match d.admit_points(here, p.gen, p.low, scene.is_some()) {
        WindowPublish::Drop | WindowPublish::WaitRoom => return,
        WindowPublish::Reuse { revision } => {
            let scene = scene.expect("has_room was true");
            let old = d.link.lock().install.replace(Install { place: here, revision, low: p.low, points, scene });
            drop(old);
            return;
        }
        WindowPublish::AtlasRefused => {
            d.pending = Some(PointsDone { points: Ok(points), ..p });
            return;
        }
        WindowPublish::Ask { charge } => charge,
    };
    let scene = scene.expect("has_room was true");
    let start = Instant::now();
    let shape = d.aids.shape;
    let revision = (d.asked + 1).max(FIRST);
    d.asked = revision;
    let request = match RtgiRequest::window_cleared(here, revision, Arc::new(cleared(p.low, &shape)), sky_strength(), 1.0) {
        Ok(r) => r.written_live().with_charge(Arc::new(charge)).viewed(sky_view()).with_sun_gain(sun_gain()).with_sun_open(sun_open()),
        Err(why) => {
            error!("rtgi window: the cleared window: {why}");
            return;
        }
    };
    let (low, gen, made_ms) = (p.low, p.gen, ms(start.elapsed()));
    let install = Install { place: here, revision, low, points, scene };
    commands.queue(move |world: &mut World| {
        let there = world.get_resource::<RtgiRequest>().map(|r| (r.place(), r.revision()));
        let written = writes(there, (here, revision));
        if written {
            world.insert_resource(request);
        }
        let Some(mut driver) = world.get_resource_mut::<Driver>() else { return };
        let d = &mut *driver;
        match d.after_write(here, (revision, low), (!written).then_some(there), made_ms) {
            Some(true) => drop(d.link.lock().install.replace(install)),
            Some(false) => d.pending = Some(PointsDone { gen, low, points: Ok(install.points), ms: 0.0 }),
            None => {}
        }
    });
}

pub(super) enum WindowPublish {
    Drop,
    WaitRoom,
    Reuse { revision: u64 },
    Ask { charge: nvf_rtgi_live::Reservation },
    AtlasRefused,
}

#[cfg(test)]
pub(super) struct PublishedTestSeed {
    pub(super) here: Place,
    pub(super) gen: u64,
    pub(super) low: Point,
    pub(super) revision: u64,
    pub(super) budget: Budget,
    pub(super) scene: Arc<PreparedScene>,
    pub(super) tables: Arc<Tables>,
}

#[cfg(test)]
#[derive(Debug, PartialEq, Eq)]
pub(super) struct DriverTestState {
    pub(super) handed: Option<(u64, Point)>,
    pub(super) published: Option<Point>,
    pub(super) revision: u64,
    pub(super) want: Option<Point>,
}

impl Driver {
    #[cfg(test)]
    pub(super) fn seed_published_for_test(&mut self, seed: PublishedTestSeed) {
        self.budget = seed.budget;
        self.place = Some(seed.here);
        self.gen = seed.gen;
        self.revision = seed.revision;
        self.asked = seed.revision;
        self.published = Some(seed.low);
        self.want = Some(seed.low);
        self.handed = Some((seed.gen, seed.low));
        let bounds = crate::rtgi_collect::capture::Bounds { min: Vec3::ZERO, max: Vec3::ZERO };
        self.scene = Some(SceneCpu {
            gen: seed.gen,
            centre: Vec3::ZERO,
            scene: seed.scene,
            origin: seed.low,
            tables: seed.tables,
            gathered: bounds,
            lamps: LampScan::new(Vec::new()),
            sources: None,
        });
    }

    #[cfg(test)]
    pub(super) fn test_state(&self) -> DriverTestState {
        DriverTestState {
            handed: self.handed,
            published: self.published,
            revision: self.revision,
            want: self.want,
        }
    }

    pub(super) fn update_want(&mut self, camera: Vec3) -> Point {
        let shape = self.aids.shape;
        let below = (shape.below / shape.spacing).round() as i32;
        let want = match self.want {
            None => schedule::point_of(shape.low_point(camera), shape.spacing),
            Some(low) => schedule::recentre(low, shape.points, below, schedule::point_of(camera, shape.spacing)).unwrap_or(low),
        };
        self.want = Some(want);
        want
    }

    pub(super) fn wants_points(&self, retire_below: u64, want: Point) -> Option<u64> {
        self.scene
            .as_ref()
            .map(|s| s.gen)
            .filter(|g| *g >= retire_below && self.handed != Some((*g, want)) && self.pending.is_none() && !self.points.busy())
    }

    pub(super) fn admit_points(&mut self, here: Place, gen: u64, low: Point, has_room: bool) -> WindowPublish {
        if Some(low) != self.want || !self.scene.as_ref().is_some_and(|s| s.gen == gen) {
            return WindowPublish::Drop;
        }
        self.handed = Some((gen, low));
        if !has_room {
            return WindowPublish::WaitRoom;
        }
        if self.published == Some(low) {
            return WindowPublish::Reuse { revision: self.revision };
        }
        match self.budget.reserve("window atlas", atlas_bytes(&self.aids.shape)) {
            Ok(charge) => WindowPublish::Ask { charge },
            Err(why) => {
                self.handed = None;
                self.say("atlas", format!("rtgi window: {:08X} visit {}: the texture refused ({why}); tried again", here.cell, here.travels));
                WindowPublish::AtlasRefused
            }
        }
    }

    /// What the command that wrote (or did not write) the request of `revision` for the window from
    /// `low` does to the driver's own count of it: written (`refused` none), the request is its
    /// (its revision and window; its line said) and its points are handed on (`Some(true)`);
    /// refused (`refused`: what was there instead), nothing of the request's changes, its points
    /// wait (`Some(false)`) and the window pauses for [`RETRY`]. Of a visit no longer driven: none.
    fn after_write(&mut self, here: Place, (revision, low): (u64, Point), refused: Option<Option<(Place, u64)>>, made_ms: f64) -> Option<bool> {
        if self.place != Some(here) || self.stopped {
            return None;
        }
        if let Some(there) = refused {
            let other = there.map_or_else(String::new, |(place, r)| format!(" ({:08X} visit {}, revision {r}, is there)", place.cell, place.travels));
            self.say("write", format!("rtgi window: {:08X} visit {}: the window's texture not asked for{other}; again in {} s", here.cell, here.travels, RETRY.as_secs()));
            self.handed = None;
            self.paused = Some(Instant::now() + RETRY);
            return Some(false);
        }
        let shape = self.aids.shape;
        match self.published {
            Some(old) => {
                let kept = schedule::overlap(old, low, shape.points).map_or(0, |o| o.size.iter().map(|s| *s as usize).product());
                info!(
                    "rtgi window: recentred to {low:?} (spacing {}), revision {revision}: {kept} of {} points kept, the rest the stock light until solved; made in {made_ms:.1} ms",
                    shape.spacing,
                    shape.points.iter().product::<u32>(),
                );
            }
            None => info!("rtgi window: {:08X} visit {}: the window from {low:?} asked for, revision {revision}, {:?} points {} apart", here.cell, here.travels, shape.points, shape.spacing),
        }
        (self.revision, self.published) = (revision, Some(low));
        Some(true)
    }

    /// The visit of this frame: another one (or none) lets the last one's window go; the new one
    /// starts afresh, neither stopped nor paused, whatever the last one was.
    fn visit(&mut self, commands: &mut Commands, here: Option<Place>) {
        if here != self.place {
            self.source_budget = RebuildBudget::default();
            self.end(commands, "a travel, a load, another worldspace or an interior");
            (self.place, self.stopped, self.paused) = (here, false, None);
            self.link.lock().visit = here;
        }
    }

    /// Whether the window is paused at `now`; a pause that is over is forgotten.
    fn pausing(&mut self, now: Instant) -> bool {
        if self.paused.is_some_and(|t| now < t) {
            return true;
        }
        self.paused = None;
        false
    }

    /// The render world told of the visit `here` again where it was let go (a pause after the
    /// request was taken away, [`Driver::taken_away`]): else it would drop every install handed on
    /// for the rest of the visit (#8341).
    fn resume(&mut self, here: Place) {
        let mut s = self.link.lock();
        if s.visit != Some(here) {
            s.visit = Some(here);
        }
    }

    /// This visit's request taken away after one of its was written: everything of the window let
    /// go, then a pause; it starts again after it (the empty texture asked for first). Not stopped:
    /// exterior visits last long.
    fn taken_away(&mut self, commands: &mut Commands, here: Place) {
        self.end(commands, &format!("its request was taken away; again in {} s", RETRY.as_secs()));
        (self.place, self.paused) = (Some(here), Some(Instant::now() + RETRY));
    }
}

/// The bytes of a window's texture: four slabs of its points and a texel of shell all around,
/// eight bytes a texel (rgba16f).
pub(super) fn atlas_bytes(shape: &collect::WindowShape) -> u64 {
    let d = shape.points;
    8 * u64::from(d[0] + 2) * u64::from(d[1] + 2) * u64::from(SLABS as u32 * (d[2] + 2))
}

/// A window's volume from `low` with nothing in it, as its frame alone: every texel 0 (m = 0, the
/// stock light) in the layout the kernel writes (four slabs along z, a texel of shell all around),
/// no bytes (`RtgiRequest::window_cleared`: the texture is made zeroed, no upload).
pub(super) fn cleared(low: Point, shape: &collect::WindowShape) -> SolvedVolume {
    let d = shape.points;
    let atlas = [d[0] + 2, d[1] + 2, SLABS as u32 * (d[2] + 2)];
    let n = d.iter().map(|c| *c as usize).product();
    SolvedVolume {
        low,
        origin: low.map(|c| c as f32 * shape.spacing),
        spacing: shape.spacing,
        offset: nvf_rtgi::SolveConfig::default().offset,
        emission: 0.0,
        dimensions: d,
        atlas,
        rgba16f_le: Vec::new(),
        counts: Counts { points: n, reached: 0, unknown: n, ..Counts::default() },
        coverage: Default::default(),
        stats: Default::default(),
    }
}

#[cfg(test)]
#[path = "driver_tests.rs"]
mod tests;
