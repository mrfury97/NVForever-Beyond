//! A room as the bounce light's solver takes it (#3009, docs/design/rtgi-collect.md) [design], an
//! engineering choice, not the original game's, and a home-grown one. **Nothing in the game calls
//! it**: there is no setting, only the developer aid `NVF_PLAY_DEBUG_RTGI_COLLECT=1` (builds with the
//! aids, `crate::dev_aids`), which collects each interior once, says one line and drops what it
//! made. It solves nothing and binds no volume. Without it the plugin is not added: no resource,
//! system, thread or line.
//!
//! The parts: [`capture`], one pass over one frame on the main thread, callable on any frame;
//! [`worker`], one thread keyed by the visit; [`assemble`] on it, with the files read again by NIF
//! block and texture level (nvf_assets `model::geometry`, `texture::levels`) and the floor of the
//! cell's navmeshes; [`dump`], on request, for a private comparison.

use crate::rtgi_volume::{place, Place};
use crate::world::{Streamer, WorldData};
use assemble::{assemble, walked, Collected, Files, Limits, Stop, Tally};
use bevy::prelude::*;
use bevy::shape::Aabb3d;
use capture::{Capture, CaptureLimits, Census};
use nvf_assets::model::geometry::geometry;
use nvf_assets::texture::levels::{self, Drawn, ImageSource, Lost};
use nvf_assets::GameData;
use nvf_rtgi::{Mesh, Texture};
use std::path::PathBuf;
use std::time::Instant;
use worker::{Polled, Worker};

pub(crate) mod assemble;
pub(crate) mod capture;
mod dump;
pub(crate) mod land;
pub(crate) mod worker;

/// The aid's variable; its dump's folder.
const AID: &str = "NVF_PLAY_DEBUG_RTGI_COLLECT";
const DUMP: &str = "NVF_PLAY_DEBUG_RTGI_COLLECT_DUMP";

/// [design] How long nothing of the interior is spawned before it is taken, and how long after the
/// visit begins something still spawning refuses it (a wall that is not there cannot be missed
/// later). Actors still waiting for their parts do not count: they are left out anyway.
const QUIET: f32 = 2.0;
const GIVE_UP: f32 = 6.0;
/// [design] A model file read again: stored, and decoded (the largest the game ships is 11.2 MB
/// stored, fnv-bsa).
const NIF_STORED: usize = 64 << 20;
const NIF_DECODED: usize = 8 << 20;

pub(crate) fn wanted() -> bool {
    crate::dev_aids::var(AID).as_deref() == Some("1")
}

/// The game's files and records as the worker reads them.
pub(crate) struct Disk {
    data: GameData,
    world: (&'static fnv_esm::LoadOrder<'static>, &'static fnv_esm::Schema, &'static fnv_world::WorldIndex),
}

impl Disk {
    pub(crate) fn new(data: &GameData, world: &WorldData) -> Disk {
        Disk { data: data.clone(), world: (world.lo, world.schema, world.index) }
    }

    /// The floor of the cell's navmeshes, read again (the records' navmeshes are read whole).
    pub(crate) fn floor(&self, cell: u32) -> Result<Vec<[nvf_rtgi::V3; 3]>, String> {
        let records = fnv_nav::NavRecords::read(self.world.0);
        walked(&records.navmeshes, cell).map_err(|e| format!("the floor: {e}"))
    }
}

impl Files for Disk {
    type File = Vec<u8>;

    fn model_file(&self, path: &str, max_bytes: usize) -> Result<Self::File, String> {
        self.data.read_at_most(path, NIF_STORED, NIF_DECODED.min(max_bytes)).ok_or("in no source")?.map_err(|e| e.to_string())
    }

    fn meshes(&self, file: &Self::File, wanted: &[(u32, &str, Option<Aabb3d>)]) -> Result<Vec<Mesh>, String> {
        let shapes: Vec<(u32, &str)> = wanted.iter().map(|(b, name, _)| (*b, *name)).collect();
        let read = geometry(file, &self.data.schema, &shapes)?;
        let check = |(g, (b, _, drawn)): (nvf_assets::model::geometry::Geometry, &(u32, &str, Option<Aabb3d>))| if g.same_box(*drawn) { Ok(g.mesh) } else { Err(format!("block {b}: its box is not the drawn mesh's")) };
        read.into_iter().zip(wanted).map(check).collect()
    }

    fn texture_file(&self, path: &str) -> Result<Self::File, Lost> {
        levels::file_bytes(&self.data, path, levels::MOST_BYTES)
    }

    fn texture(&self, file: &Self::File, from: &ImageSource, drawn: &Drawn, tested: bool) -> Result<Texture, Lost> {
        levels::levels(file, from.usage, drawn, tested)
    }

    fn actor(&self, reference: u32) -> bool {
        self.base_sig(reference).is_some_and(|sig| matches!(&sig, b"NPC_" | b"CREA"))
    }

    fn takeable(&self, reference: u32) -> bool {
        self.base_sig(reference).is_some_and(|sig| crate::world::is_item(&sig))
    }

    fn door(&self, reference: u32) -> bool {
        self.base_sig(reference).is_some_and(|sig| &sig == b"DOOR")
    }
}

impl Disk {
    /// The record type of a placed reference's base.
    fn base_sig(&self, reference: u32) -> Option<[u8; 4]> {
        let (lo, schema, index) = self.world;
        let base = index.placement(lo, schema, reference).and_then(|p| p.base).and_then(|b| fnv_world::placed::base_object(lo, schema, b));
        base.map(|b| b.sig)
    }
}

/// What the aid's line says of a collected room.
struct Summary {
    instances: usize,
    meshes: usize,
    materials: usize,
    textures: usize,
    lamps: usize,
    directionals: usize,
    rooms: usize,
    floor: usize,
    seeds: usize,
    tally: Tally,
}

impl Summary {
    fn of(c: &Collected) -> Summary {
        let s = &c.scene;
        Summary {
            instances: s.instances.len(),
            meshes: s.meshes.len(),
            materials: s.materials.len(),
            textures: s.textures.len(),
            lamps: c.light.lamps.len(),
            directionals: c.light.directionals.len(),
            rooms: c.rooms.len(),
            floor: c.floor.len(),
            seeds: c.seeds.points.len(),
            tally: c.tally,
        }
    }
}

/// What the worker says of a visit: counts, and the room itself only where a dump is asked for
/// (what it made is dropped on the worker otherwise, not in a frame).
struct Report {
    outcome: Result<Summary, Stop>,
    collected: Option<Collected>,
    navmeshes_ms: f64,
    assembly_ms: f64,
}

/// The aid's state: the visit it looks at, and its one worker.
#[derive(Resource, Default)]
struct Aid {
    worker: Worker<Report>,
    visit: Option<Place>,
    /// Seconds of this visit looked at, and of them those with nothing spawning.
    waited: f32,
    quiet: f32,
    /// Collected, or refused: nothing more for this visit.
    done: bool,
    /// What the capture of the visit at work found.
    census: Census,
    capture_ms: f64,
    started: Option<Instant>,
    dump: Option<PathBuf>,
}

/// The aid's plugin where it is `wanted` ([`wanted`]); nothing at all otherwise.
pub(crate) fn add(app: &mut App, wanted: bool) {
    if wanted {
        app.add_plugins(RtgiCollectPlugin);
    }
}

struct RtgiCollectPlugin;

impl Plugin for RtgiCollectPlugin {
    fn build(&self, app: &mut App) {
        let dump = crate::dev_aids::var(DUMP).filter(|v| !v.is_empty()).map(PathBuf::from).filter(|folder| {
            let allowed = fnv_install::guard_write(folder, None);
            if let Err(e) = &allowed {
                error!("rtgi collect: {DUMP}: {e}; nothing is written");
            }
            allowed.is_ok()
        });
        info!("rtgi collect: on, each interior once, {QUIET} s after nothing of it is spawned; dump {dump:?}; nothing is solved or bound");
        app.insert_resource(Aid { dump, ..default() }).add_systems(Last, look);
    }
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1e3
}

/// Once a frame in `Last`, after propagation: the worker's result, then the visit's capture once
/// it has been quiet for long enough.
fn look(mut aid: ResMut<Aid>, time: Res<Time<Real>>, streamer: Option<Res<Streamer>>, script: Option<Res<nvf_play::script::ScriptState>>, world: Option<Res<WorldData>>, data: Option<Res<GameData>>, capture: Capture) {
    let here = place(streamer.as_deref(), script.as_deref());
    match aid.worker.poll(here) {
        Polled::Done(Ok(report)) => say(&aid, report, here),
        Polled::Done(Err(panic)) => error!("rtgi collect: {}: a panic in the worker, {panic}; stock light", visit(aid.visit)),
        // Another place, a load or the exit: no result, no line.
        Polled::Stale | Polled::Idle | Polled::Busy => {}
    }
    if here != aid.visit {
        *aid = Aid { worker: std::mem::take(&mut aid.worker), visit: here, dump: aid.dump.take(), ..default() };
    }
    let (Some(here), Some(streamer), Some(world), Some(data)) = (here, streamer, world, data) else { return };
    if aid.done || aid.worker.busy() {
        return;
    }
    // Under the start's screen the visit's game is none until the scripts are made and a save put
    // back (`place`): nothing is taken before, or its key would not be the visit's.
    if script.is_some_and(|s| s.loading() || s.pending_game_waiting()) {
        return;
    }
    let dt = time.delta_secs();
    let interior = streamer.loaded.get(&(i32::MIN, i32::MIN)).copied();
    let spawning = !streamer.settled || !streamer.spawning.is_empty() || interior.is_none();
    aid.waited += dt;
    aid.quiet = if spawning { 0.0 } else { aid.quiet + dt };
    if spawning && aid.waited >= GIVE_UP {
        aid.done = true;
        return info!("rtgi collect: {}: refused, still spawning after {GIVE_UP} s; stock light for the visit", visit(Some(here)));
    }
    let Some(interior) = interior.filter(|_| aid.quiet >= QUIET) else { return };
    aid.done = true;
    let start = Instant::now();
    let taken = capture.take(interior, here.cell, &CaptureLimits::default());
    aid.capture_ms = ms(start);
    let (observed, census) = match taken {
        Ok(t) => t,
        Err(why) => return info!("rtgi collect: {}: refused in the capture, {why}; {:.2} ms; stock light for the visit", visit(Some(here)), aid.capture_ms),
    };
    aid.census = census;
    aid.started = Some(Instant::now());
    let disk = Disk::new(&data, &world);
    let (cell, dump) = (here.cell, aid.dump.is_some());
    let work = move |cancel: &(dyn Fn() -> bool + Sync)| {
        let start = Instant::now();
        let records = fnv_nav::NavRecords::read(disk.world.0);
        let navmeshes_ms = ms(start);
        let start = Instant::now();
        let outcome = walked(&records.navmeshes, cell).map_err(|e| Stop::Refused(format!("the floor: {e}")));
        drop(records);
        let outcome = outcome.and_then(|floor| assemble(observed, floor, &disk, &Limits::default(), cancel));
        let assembly_ms = ms(start);
        // Kept for a dump, which is written only once the visit has taken the result.
        let (outcome, collected) = match outcome {
            Ok(c) => (Ok(Summary::of(&c)), (dump && !cancel()).then_some(c)),
            Err(e) => (Err(e), None),
        };
        Report { outcome, collected, navmeshes_ms, assembly_ms }
    };
    if let Err(why) = aid.worker.start(here, work) {
        info!("rtgi collect: {}: refused, {why}; stock light for the visit", visit(Some(here)));
    }
}

fn visit(place: Option<Place>) -> String {
    place.map_or_else(|| "no interior".into(), |p| format!("{:08X} visit {}", p.cell, p.travels))
}

/// The aid's one line of a visit; the dump of it, where asked for, on a thread of its own.
fn say(aid: &Aid, report: Report, here: Option<Place>) {
    let (c, worker) = (&aid.census, aid.started.map_or(0.0, ms));
    let times = format!(
        "capture {:.2} ms in one pass on the main thread ({} shapes, {} B copied, {} transient lights left out), worker {worker:.1} ms (navmeshes {:.1}, files and order {:.1})",
        aid.capture_ms, c.candidates, c.live_bytes, c.transient, report.navmeshes_ms, report.assembly_ms
    );
    let at = visit(aid.visit);
    match &report.outcome {
        Ok(got) => {
            let t = &got.tally;
            info!(
                "rtgi collect: {at}: {} instances ({} left out as actors by record; of {} shapes: {} actors and effects, {} unseen, {} elsewhere, {} see-through), {} meshes ({} files, {} copied), {} materials, {} textures ({} grey, {} white), {} lamps, {} directionals, {} rooms, {} floor triangles, {} seeds, {} triangles, {:.1} MiB; {times}",
                got.instances,
                t.actors,
                c.candidates,
                c.actors_and_effects,
                c.unseen,
                c.elsewhere,
                c.see_through,
                got.meshes,
                t.files,
                t.live,
                got.materials,
                got.textures,
                t.grey,
                t.white,
                got.lamps,
                got.directionals,
                got.rooms,
                got.floor,
                got.seeds,
                t.triangles,
                t.bytes as f64 / f64::from(1 << 20),
            );
        }
        Err(Stop::Refused(why)) => info!("rtgi collect: {at}: refused, {why}; {times}; stock light for the visit"),
        Err(Stop::Cancelled) => {}
    }
    let (Some(collected), Some(folder), Some(place)) = (report.collected, aid.dump.clone(), here) else { return };
    let write = move || match dump::publish(&folder, place, &collected) {
        Ok(line) => info!("rtgi collect: dump: {line}"),
        Err(e) => error!("rtgi collect: dump: {e}; none is written"),
    };
    if let Err(e) = std::thread::Builder::new().name("rtgi collect dump".into()).spawn(write) {
        error!("rtgi collect: dump: no thread, {e}; none is written");
    }
}

#[cfg(test)]
mod assemble_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod window_tests;
